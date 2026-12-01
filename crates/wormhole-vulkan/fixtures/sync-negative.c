/* SPDX-License-Identifier: GPL-3.0-only */
/* Independent recording-only negative control: deliberately omit the
 * dependency between two overlapping transfer writes. Never submit it. */
#include <vulkan/vulkan.h>
#include <stdio.h>
#include <stdint.h>
#include <string.h>
#define CHECK(x) do{if(!(x)){fprintf(stderr,"failed at line %d\n",__LINE__);return 1;}}while(0)
static unsigned hazard,other;
static VKAPI_ATTR VkBool32 VKAPI_CALL debug(VkDebugUtilsMessageSeverityFlagBitsEXT severity,VkDebugUtilsMessageTypeFlagsEXT type,const VkDebugUtilsMessengerCallbackDataEXT *data,void *user){
    (void)type;(void)user;
    if(severity&VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT){
        if(data->pMessageIdName&&strstr(data->pMessageIdName,"SYNC-HAZARD-WRITE-AFTER-WRITE"))hazard++;
        else other++;
        fprintf(stderr,"%s\n",data->pMessage);
    }
    return VK_FALSE;
}
int main(void){
    const char *layer="VK_LAYER_KHRONOS_validation",*ext=VK_EXT_DEBUG_UTILS_EXTENSION_NAME;
    VkApplicationInfo app={.sType=VK_STRUCTURE_TYPE_APPLICATION_INFO,.apiVersion=VK_API_VERSION_1_3};
    VkDebugUtilsMessengerCreateInfoEXT callback={.sType=VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CREATE_INFO_EXT,
        .messageSeverity=VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT,.messageType=VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT,.pfnUserCallback=debug};
    VkInstanceCreateInfo ci={.sType=VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,.pNext=&callback,.pApplicationInfo=&app,
        .enabledLayerCount=1,.ppEnabledLayerNames=&layer,.enabledExtensionCount=1,.ppEnabledExtensionNames=&ext};
    VkInstance instance;CHECK(vkCreateInstance(&ci,NULL,&instance)==VK_SUCCESS);
    PFN_vkCreateDebugUtilsMessengerEXT create=(PFN_vkCreateDebugUtilsMessengerEXT)vkGetInstanceProcAddr(instance,"vkCreateDebugUtilsMessengerEXT");
    PFN_vkDestroyDebugUtilsMessengerEXT destroy=(PFN_vkDestroyDebugUtilsMessengerEXT)vkGetInstanceProcAddr(instance,"vkDestroyDebugUtilsMessengerEXT");
    VkDebugUtilsMessengerEXT messenger;CHECK(create&&destroy&&create(instance,&callback,NULL,&messenger)==VK_SUCCESS);
    uint32_t n=1;VkPhysicalDevice physical;CHECK(vkEnumeratePhysicalDevices(instance,&n,&physical)==VK_SUCCESS&&n==1);
    VkPhysicalDeviceProperties props;vkGetPhysicalDeviceProperties(physical,&props);CHECK(props.deviceType==VK_PHYSICAL_DEVICE_TYPE_CPU);
    uint32_t count=0;vkGetPhysicalDeviceQueueFamilyProperties(physical,&count,NULL);CHECK(count&&count<=64);
    VkQueueFamilyProperties families[64];vkGetPhysicalDeviceQueueFamilyProperties(physical,&count,families);
    uint32_t family=0;while(family<count&&!(families[family].queueFlags&VK_QUEUE_TRANSFER_BIT))family++;CHECK(family<count);
    float priority=1.0f;VkDeviceQueueCreateInfo qi={.sType=VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,.queueFamilyIndex=family,.queueCount=1,.pQueuePriorities=&priority};
    VkDeviceCreateInfo di={.sType=VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,.queueCreateInfoCount=1,.pQueueCreateInfos=&qi};
    VkDevice device;CHECK(vkCreateDevice(physical,&di,NULL,&device)==VK_SUCCESS);
    VkBufferCreateInfo bi={.sType=VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,.size=64,.usage=VK_BUFFER_USAGE_TRANSFER_DST_BIT,.sharingMode=VK_SHARING_MODE_EXCLUSIVE};
    VkBuffer buffer;CHECK(vkCreateBuffer(device,&bi,NULL,&buffer)==VK_SUCCESS);
    VkMemoryRequirements req;vkGetBufferMemoryRequirements(device,buffer,&req);
    uint32_t index=0;while(index<32&&!(req.memoryTypeBits&(1u<<index)))index++;CHECK(index<32);
    VkMemoryAllocateInfo ai={.sType=VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,.allocationSize=req.size,.memoryTypeIndex=index};
    VkDeviceMemory memory;CHECK(vkAllocateMemory(device,&ai,NULL,&memory)==VK_SUCCESS&&vkBindBufferMemory(device,buffer,memory,0)==VK_SUCCESS);
    VkCommandPoolCreateInfo pi={.sType=VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,.queueFamilyIndex=family};
    VkCommandPool pool;CHECK(vkCreateCommandPool(device,&pi,NULL,&pool)==VK_SUCCESS);
    VkCommandBufferAllocateInfo ca={.sType=VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,.commandPool=pool,.level=VK_COMMAND_BUFFER_LEVEL_PRIMARY,.commandBufferCount=1};
    VkCommandBuffer cb;CHECK(vkAllocateCommandBuffers(device,&ca,&cb)==VK_SUCCESS);
    VkCommandBufferBeginInfo begin={.sType=VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO};CHECK(vkBeginCommandBuffer(cb,&begin)==VK_SUCCESS);
    vkCmdFillBuffer(cb,buffer,0,64,1);vkCmdFillBuffer(cb,buffer,0,64,2);CHECK(vkEndCommandBuffer(cb)==VK_SUCCESS);
    vkDestroyCommandPool(device,pool,NULL);vkDestroyBuffer(device,buffer,NULL);vkFreeMemory(device,memory,NULL);vkDestroyDevice(device,NULL);
    destroy(instance,messenger,NULL);vkDestroyInstance(instance,NULL);
    CHECK(hazard>=1&&other==0);puts("V06S SYNC NEGATIVE PASS overlapping_writes_detected=1 never_submitted=1");return 0;
}
