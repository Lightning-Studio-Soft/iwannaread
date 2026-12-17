#include <stdio.h>
#include <stddef.h>
#include <linux/videodev2.h>
#define S(t) printf("size %s %zu\n", #t, sizeof(struct t))
#define O(t,f) printf("off %s.%s %zu\n", #t, #f, offsetof(struct t, f))
#define I(x) printf("ioctl %s 0x%08lx\n", #x, (unsigned long)(x))
int main(void){
 S(v4l2_capability); S(v4l2_fmtdesc); S(v4l2_format); S(v4l2_pix_format); S(v4l2_requestbuffers); S(v4l2_buffer);
 S(v4l2_frmsizeenum); S(v4l2_frmivalenum); S(v4l2_streamparm); S(v4l2_captureparm); S(v4l2_outputparm); S(v4l2_fract); S(timeval);
 O(v4l2_format,fmt); O(v4l2_buffer,timestamp); O(v4l2_buffer,timecode); O(v4l2_buffer,sequence); O(v4l2_buffer,memory); O(v4l2_buffer,m); O(v4l2_buffer,length); O(v4l2_buffer,reserved2); O(v4l2_buffer,request_fd);
 O(v4l2_buffer,flags); O(v4l2_buffer,field); O(v4l2_buffer,bytesused);
 O(v4l2_frmsizeenum,type); O(v4l2_frmsizeenum,discrete); O(v4l2_frmsizeenum,reserved);
 O(v4l2_frmivalenum,type); O(v4l2_frmivalenum,discrete); O(v4l2_frmivalenum,reserved);
 O(v4l2_streamparm,parm); O(v4l2_captureparm,timeperframe); O(v4l2_outputparm,timeperframe);
 O(v4l2_pix_format,colorspace); O(v4l2_pix_format,priv); O(v4l2_pix_format,flags); O(v4l2_pix_format,ycbcr_enc); O(v4l2_pix_format,quantization); O(v4l2_pix_format,xfer_func);
 O(v4l2_capability,capabilities); O(v4l2_capability,device_caps); O(v4l2_fmtdesc,pixelformat); O(v4l2_fmtdesc,mbus_code);
 I(VIDIOC_QUERYCAP); I(VIDIOC_ENUM_FMT); I(VIDIOC_G_FMT); I(VIDIOC_S_FMT); I(VIDIOC_TRY_FMT); I(VIDIOC_REQBUFS); I(VIDIOC_QUERYBUF);
 I(VIDIOC_QBUF); I(VIDIOC_DQBUF); I(VIDIOC_STREAMON); I(VIDIOC_STREAMOFF); I(VIDIOC_G_PARM); I(VIDIOC_S_PARM);
 I(VIDIOC_ENUM_FRAMESIZES); I(VIDIOC_ENUM_FRAMEINTERVALS);
 printf("fourcc YUYV 0x%08x UYVY 0x%08x NV12 0x%08x MJPG 0x%08x JPEG 0x%08x\n", V4L2_PIX_FMT_YUYV, V4L2_PIX_FMT_UYVY, V4L2_PIX_FMT_NV12, V4L2_PIX_FMT_MJPEG, V4L2_PIX_FMT_JPEG);
 printf("caps CAPTURE 0x%x OUTPUT 0x%x STREAMING 0x%x READWRITE 0x%x DEVICE_CAPS 0x%x META 0x%x MPLANE 0x%x\n", V4L2_CAP_VIDEO_CAPTURE, V4L2_CAP_VIDEO_OUTPUT, V4L2_CAP_STREAMING, V4L2_CAP_READWRITE, V4L2_CAP_DEVICE_CAPS, V4L2_CAP_META_CAPTURE, V4L2_CAP_VIDEO_CAPTURE_MPLANE);
 printf("flags TS_MASK 0x%x MONO 0x%x COPY 0x%x SRC_MASK 0x%x SOE 0x%x ERROR 0x%x\n", V4L2_BUF_FLAG_TIMESTAMP_MASK, V4L2_BUF_FLAG_TIMESTAMP_MONOTONIC, V4L2_BUF_FLAG_TIMESTAMP_COPY, V4L2_BUF_FLAG_TSTAMP_SRC_MASK, V4L2_BUF_FLAG_TSTAMP_SRC_SOE, V4L2_BUF_FLAG_ERROR);
 printf("cs SMPTE170M %d REC709 %d SRGB %d JPEG %d; enc 601 %d 709 %d; quant FULL %d LIM %d\n", V4L2_COLORSPACE_SMPTE170M, V4L2_COLORSPACE_REC709, V4L2_COLORSPACE_SRGB, V4L2_COLORSPACE_JPEG, V4L2_YCBCR_ENC_601, V4L2_YCBCR_ENC_709, V4L2_QUANTIZATION_FULL_RANGE, V4L2_QUANTIZATION_LIM_RANGE);
 printf("PIX_FMT_PRIV_MAGIC 0x%x\n", V4L2_PIX_FMT_PRIV_MAGIC);
 return 0; }
